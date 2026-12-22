       IDENTIFICATION DIVISION.
       PROGRAM-ID. JSCALL.
      * CALL of functions the page supplies: BY VALUE passes a 32-bit
      * integer, BY REFERENCE the address of the item's bytes, and
      * RETURNING takes the result (all 64 bits into an 8-byte item).
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 WIDTH      PIC 9(4) VALUE 640.
       01 PRICE      PIC 9(3)V99 VALUE 12.75.
       01 TITLE      PIC X(12) VALUE "COBOL ON WEB".
       01 AREA-OUT   PIC S9(9).
       01 BIG        BINARY-DOUBLE.
       01 BIG-SHOWN  PIC 9(12).
       PROCEDURE DIVISION.
           DISPLAY "BEFORE".
           CALL "multiply" USING BY VALUE WIDTH BY VALUE -2
               RETURNING AREA-OUT.
           DISPLAY "AREA " AREA-OUT.
           CALL "setTitle" USING BY REFERENCE TITLE BY VALUE 12.
           DISPLAY "TITLE " TITLE.
           CALL "whole" USING BY VALUE PRICE RETURNING AREA-OUT.
           DISPLAY "WHOLE " AREA-OUT.
           CALL "bigNumber" RETURNING BIG.
           MOVE BIG TO BIG-SHOWN.
           DISPLAY "BIG " BIG-SHOWN.
           MOVE 3 TO RETURN-CODE
           STOP RUN.
